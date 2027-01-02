// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! What the values of a part do, as the editor shows it (docs/UI.md §4, §8): the numbers of the mock-ups' patch, those
//! that docs/MATH.md gives for some values, every step of every scale by way of its text and back, and what a user
//! writes with a unit.

use keptone_engine::pitch::{self, FixedDetune};
use keptone_engine::{eg, level, peg, random};
use keptone_host::parameters::{Extent, Parameter};
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Curve, Mode};
use keptone_ui::canvas;
use keptone_ui::meaning::{self, Quantity, Terms, Unit, of, rest, typed};
use keptone_ui::theme::Numbers;
use keptone_ui::words::Language;

/// What the numbers take at A4 = 440 Hz, by the default settings.
fn terms() -> Terms {
    Terms::new(&Settings::default(), 440.0, 0.0).unwrap()
}

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// A part of the initial patch with some values.
fn part(values: &[(&str, f64)]) -> Part {
    let mut part = Part::initial(true);
    for (name, value) in values {
        assert!(part.set_value(named(name), *value), "{name}");
    }
    part
}

/// The text of what a quantity comes to in a part.
fn text(quantity: Quantity, part: &Part) -> String {
    quantity.unit().text(quantity.of(part, &terms()))
}

/// The patch of docs/mockups/README.md.
fn example() -> Part {
    let mut example = part(&[("voice.algorithm", 18.0), ("voice.feedback", 5.0)]);
    for (number, (coarse, level)) in (1..).zip([
        (1.0, 99.0),
        (14.0, 58.0),
        (1.0, 74.0),
        (1.0, 79.0),
        (3.0, 70.0),
        (1.0, 62.0),
    ]) {
        example.set_value(named(&format!("voice.op{number}.coarse")), coarse);
        example.set_value(named(&format!("voice.op{number}.output_level")), level);
    }
    example
}

#[test]
fn the_mock_ups_patch_has_its_numbers() {
    let example = example();
    let levels = [
        "0.00 dB",
        "0.360 rad",
        "1.440 rad",
        "2.221 rad",
        "1.019 rad",
        "0.509 rad",
    ];
    let frequencies = ["440.0 Hz", "6160.0 Hz", "440.0 Hz", "440.0 Hz", "1320.0 Hz", "440.0 Hz"];
    let ratios = ["×1.00", "×14.00", "×1.00", "×1.00", "×3.00", "×1.00"];
    for own in 0..6 {
        // The first of what an output level does is what the operator is there for.
        let shown = of(named(&format!("voice.op{}.output_level", own + 1)), &example);
        assert_eq!(text(shown[0], &example), levels[own]);
        assert_eq!(text(Quantity::Frequency(own), &example), frequencies[own]);
        assert_eq!(text(Quantity::Ratio(own), &example), ratios[own]);
        assert_eq!(text(Quantity::Detune(own), &example), "±0 c");
        assert_eq!(text(Quantity::Fine(own), &example), "±0%");
    }
    assert_eq!(text(Quantity::Level(2), &example), "−18.81 dB");
    assert_eq!(text(Quantity::Loop, &example), "0.180 rad");
    assert_eq!(text(Quantity::FullLoop, &example), "1.571 rad");
    // A loop through several operators has all of their gains.
    let mut loops = example.clone();
    assert!(loops.set_value(named("voice.algorithm"), 4.0));
    assert_eq!(text(Quantity::Loop, &loops), "0.144 rad");
    assert_eq!(text(Quantity::FullLoop, &loops), "248.050 rad");
    // And there is none where one of them does not play.
    let mut few = terms();
    for (operators, is_there) in [(5, false), (6, true), (9, true)] {
        few.operators = operators;
        assert_eq!(Quantity::FullLoop.of(&loops, &few) > 0.0, is_there, "{operators}");
    }
    // So on the graph, where a frequency of its own stands as that.
    assert_eq!(
        canvas::words(2, &example, &terms(), Language::English),
        ["×1.00", "1.440 rad"]
    );
    assert_eq!(
        canvas::words(0, &example, &terms(), Language::English),
        ["×1.00", "0.00 dB"]
    );
    let fixed = part(&[("voice.op1.mode", 1.0), ("voice.op1.coarse", 2.0)]);
    assert_eq!(
        canvas::words(0, &fixed, &terms(), Language::English),
        ["100.0 Hz", "0.00 dB"]
    );
    let expected = ["Feedback 5", "β 0.180", "full level β 1.571"];
    assert_eq!(
        canvas::loop_words(&example, &terms(), None, (Numbers::Compact, Language::English)),
        expected
    );
    // By a theme that has all figures: it is 0.18005332284024578…, of which the mock-up has the last two otherwise.
    let whole = &canvas::loop_words(&example, &terms(), None, (Numbers::Full, Language::English))[1];
    assert_eq!(whole, "β 0.180053322840246");
    // An operator that nobody hears but through others has its level second, and one that is heard has it first.
    let kinds = |own: usize| of(named(&format!("voice.op{own}.output_level")), &example);
    assert_eq!(kinds(1), [Quantity::Level(0), Quantity::Index(0)]);
    assert_eq!(kinds(3), [Quantity::Index(2), Quantity::Level(2)]);
}

#[test]
fn values_do_what_the_mathematics_has_them_do() {
    let own = part(&[
        ("voice.lfo.speed", 99.0),
        ("voice.lfo.delay", 99.0),
        ("voice.lfo.pitch_depth", 99.0),
        ("voice.lfo.amplitude_depth", 99.0),
        ("voice.pitch_sensitivity", 7.0),
        ("voice.op1.amplitude_sensitivity", 3.0),
        ("voice.op1.velocity_sensitivity", 7.0),
        ("voice.op1.coarse", 0.0),
        ("voice.op1.fine", 1.0),
        ("voice.op2.mode", 1.0),
        ("voice.op2.coarse", 2.0),
        ("voice.op2.fine", 50.0),
        ("voice.op1.eg.level.2", 60.0),
        ("voice.pitch_eg.level.1", 99.0),
        ("voice.pitch_eg.level.2", 0.0),
        ("voice.transpose", 12.0),
        ("function.pitch_bend_range", 7.0),
        ("function.portamento_time", 99.0),
    ]);
    // docs/MATH.md §6.1, §6.4, §2.4, §7.2, §3.2, §2.2, §2.3, §5, §2.1 and §7.3.
    for (quantity, expected) in [
        (Quantity::LfoFrequency, "49.25 Hz"),
        (Quantity::LfoWait, "2.75 s"),
        (Quantity::LfoRise, "688 ms"),
        (Quantity::Vibrato, "+1190.6 c"),
        (Quantity::Tremolo(0), "−48.16 dB"),
        (Quantity::Velocity(0), "−42.14 dB"),
        (Quantity::Ratio(0), "×0.505"),
        (Quantity::Fine(0), "+1%"),
        (Quantity::Frequency(1), "316.2 Hz"),
        (Quantity::Stage(0, 1), "−28.60 dB"),
        (Quantity::Stage(0, 0), "0.00 dB"),
        (Quantity::PitchStage(0), "+4762.5 c"),
        (Quantity::PitchStage(1), "−4800 c"),
        (Quantity::Transposition, "−12 st"),
        (Quantity::Bend, "+7 st"),
        // 1.609 of an octave's fourths, ln 5, at 1/22.004 octaves a second and four times that for each octave.
        (Quantity::Glide, "8.85 s"),
    ] {
        assert_eq!(text(quantity, &own), expected, "{quantity:?}");
    }
    // At rest there is none of all this.
    let initial = Part::initial(true);
    for quantity in [
        Quantity::Vibrato,
        Quantity::PitchStage(0),
        Quantity::Transposition,
        Quantity::Detune(0),
    ] {
        assert_eq!(quantity.of(&initial, &terms()), 0.0, "{quantity:?}");
    }
    for quantity in [
        Quantity::Tremolo(0),
        Quantity::Velocity(0),
        Quantity::Glide,
        Quantity::Loop,
        Quantity::LfoWait,
    ] {
        assert_eq!(quantity.of(&initial, &terms()), 0.0, "{quantity:?}");
    }
    assert_eq!(text(Quantity::Level(1), &initial), "silent");
    assert_eq!(text(Quantity::Index(1), &initial), "0.000 rad");
}

#[test]
fn a_line_moves_a_phase_by_its_share_of_an_index() {
    let (mut own, line) = (example(), named("graph.op5.to.op4"));
    let at = |own: &mut Part, factor: f64| {
        assert!(own.set_value(line, factor));
        assert_eq!(of(line, own), [Quantity::Line(4, 3)]);
        text(Quantity::Line(4, 3), own)
    };
    // By docs/MATH.md §8.4: an index of 1.019 rad, all of it, a half, none, and the other way round.
    for (factor, expected) in [
        (1.0, "1.019 rad"),
        (0.5, "0.509 rad"),
        (0.0, "0.000 rad"),
        (-0.25, "\u{2212}0.255 rad"),
    ] {
        assert_eq!(at(&mut own, factor), expected);
    }
    // One that feeds back takes as much as FB says, here an eighth of 1.440 rad.
    let back = named("graph.op3.to.op3");
    assert_eq!(of(back, &own), [Quantity::Line(2, 2)]);
    assert_eq!(text(Quantity::Line(2, 2), &own), "0.180 rad");
    assert!(own.set_value(back, -0.5));
    assert_eq!(text(Quantity::Line(2, 2), &own), "\u{2212}0.090 rad");
    // It is written by its radians as well, and where there is no line it does nothing.
    let typed = |text: &str| typed(text, Parameter::Part(0, line), &own, &terms());
    let value = typed("-0.5 rad").unwrap();
    let mut other = own.clone();
    assert!(other.set_value(line, value));
    assert!(
        (Quantity::Line(4, 3).of(&other, &terms()) + 0.5).abs() < 1e-12,
        "{value}"
    );
    assert_eq!(typed("0.125"), Some(0.125));
    assert_eq!(of(named("graph.op4.to.op5"), &own), []);
}

#[test]
fn a_frequency_goes_by_the_tuning_and_by_the_detune() {
    let own = part(&[
        ("voice.op1.detune", 14.0),
        ("voice.op2.mode", 1.0),
        ("voice.op2.coarse", 3.0),
        ("voice.op2.detune", 14.0),
    ]);
    // A4 at 442 Hz, and all of it a semitone up, but for what goes by no key.
    let tuned = Terms::new(&Settings::default(), 442.0, 100.0).unwrap();
    let initial = Part::initial(true);
    let text = |quantity: Quantity, part: &Part| quantity.unit().text(quantity.of(part, &tuned));
    assert_eq!(text(Quantity::Frequency(0), &initial), "468.3 Hz");
    let pitch = (442.0f64 / 440.0).log2() + 440.0f64.log2() + 1.0 / 12.0;
    let (cents, law) = (1_200.0 * pitch::detune(14.0, pitch), FixedDetune::Msfa);
    assert!((Quantity::Detune(0).of(&own, &tuned) - cents).abs() < 1e-9 && cents > 1.0);
    let hertz = Quantity::Frequency(0).of(&own, &tuned);
    assert!((hertz / (pitch + cents / 1_200.0).exp2() - 1.0).abs() < 1e-12);
    let fixed = 1_200.0 * pitch::fixed_detune(14.0, law);
    assert!((Quantity::Detune(1).of(&own, &tuned) - fixed).abs() < 1e-9 && (fixed - cents).abs() > 0.1);
    let hertz = Quantity::Frequency(1).of(&own, &tuned);
    assert!((hertz / 1_000.0 - (fixed / 1_200.0).exp2()).abs() < 1e-12);
}

#[test]
fn the_keyboard_scales_a_level_at_its_two_ends() {
    // −LIN to the left of C3 and +EXP to the right, whose groups of three keys are 13 and 16.
    let own = part(&[
        ("voice.op1.break_point", 39.0),
        ("voice.op1.left_depth", 60.0),
        ("voice.op1.right_depth", 40.0),
        ("voice.op1.right_curve", 2.0),
    ]);
    let side = |curve, depth| level::Side { curve, depth };
    let sides = [
        side(Curve::NegativeLinear, 60.0),
        side(Curve::PositiveExponential, 40.0),
    ];
    for (end, key) in [21.0, 108.0].into_iter().enumerate() {
        let steps = 32.0 * level::keyboard_scaling(level::distance(key, 39.0), sides[0], sides[1]).value;
        let expected = 20.0 * 2.0f64.log10() * steps / 256.0;
        let number = Quantity::Scaling(0, end).of(&own, &terms());
        assert!(
            (number - expected).abs() < 1e-9 && (number < -20.0) == (end == 0),
            "{end}: {number}, {expected}"
        );
    }
}

/// A fall takes its levels' distance by the envelope's speed (docs/MATH.md §4), after the segments before it, and the
/// settings have a say in it.
#[test]
fn an_envelope_s_segments_take_their_time() {
    let own = part(&[
        ("voice.op1.eg.rate.2", 50.0),
        ("voice.op1.eg.level.2", 60.0),
        ("voice.op1.eg.rate.4", 30.0),
        ("voice.op1.eg.level.3", 80.0),
    ]);
    let steps = |from: f64, to: f64| level::envelope(from).unwrap() - level::envelope(to).unwrap();
    for clock_hz in [49_096.0, 60_000.0] {
        let mut settings = Settings::default();
        assert!(settings.set(settings::number_of("eg.clock_hz").unwrap(), Value::Number(clock_hz)));
        let terms = Terms::new(&settings, 440.0, 0.0).unwrap();
        let speed = |rate: f64| eg::speed(eg::rate(rate, 0.0, 69.0), clock_hz, eg::RateLaw::Dx7);
        // The last one ends where the DX7's level is at its floor, 16 steps, which is 208 above that of a level of 0
        // at full output (§4.6).
        for (segment, expected) in [
            (1, steps(99.0, 60.0) / speed(50.0)),
            (3, (level::envelope(80.0).unwrap() - 208.0) / speed(30.0)),
        ] {
            let time = Quantity::Segment(0, segment).of(&own, &terms);
            assert!((time / expected - 1.0).abs() < 1e-12, "{segment}: {time}, {expected}");
        }
    }
    // The pitch's by its own speed, the last one from where the third has left it.
    let pitch = part(&[
        ("voice.pitch_eg.level.1", 99.0),
        ("voice.pitch_eg.rate.1", 40.0),
        ("voice.pitch_eg.level.3", 0.0),
        ("voice.pitch_eg.rate.4", 50.0),
    ]);
    for (segment, octaves, rate) in [(0, peg::level(99.0), 40.0), (3, -peg::level(0.0), 50.0)] {
        let time = Quantity::PitchSegment(segment).of(&pitch, &terms());
        let expected = octaves / peg::speed(rate);
        assert!((time / expected - 1.0).abs() < 1e-12, "{segment}: {time}, {expected}");
    }
    // One that goes nowhere waits, and one whose speed is none never ends.
    assert!(Quantity::Segment(0, 0).of(&own, &terms()) < 0.1);
    let still = part(&[("voice.pitch_eg.rate.1", -2_000.0), ("voice.pitch_eg.level.1", 60.0)]);
    assert_eq!(text(Quantity::PitchSegment(0), &still), "∞");
}

/// Every parameter whose value does something that the editor has a number for, in a part.
fn meant(part: &Part) -> Vec<(Parameter, Quantity)> {
    let every = Parameter::all(Extent::new(1, 6)).filter_map(|parameter| match parameter {
        Parameter::Part(_, own) => Some((parameter, of(own, part))),
        _ => None,
    });
    every
        .flat_map(|(parameter, all)| all.into_iter().map(move |quantity| (parameter, quantity)))
        .collect()
}

#[test]
fn every_step_comes_back_from_its_text() {
    let mut many = vec![example(), Part::initial(true)];
    // One in which everything does something: a modulator and a carrier of a fixed frequency among them.
    let mut third = example();
    for (parameter, _) in meant(&third) {
        let Parameter::Part(_, own) = parameter else { continue };
        let (least, most) = parameter.range();
        third.set_value(own, 0.625f64.mul_add(most - least, least).round());
    }
    third.set_value(named("voice.op4.mode"), 1.0);
    many.push(third);
    let (terms, mut steps) = (terms(), 0);
    for part in many {
        for (parameter, quantity) in meant(&part) {
            let Parameter::Part(_, own) = parameter else { continue };
            // What is typed is meant for the first of its unit.
            let first = of(own, &part).into_iter().find(|other| other.unit() == quantity.unit());
            if first != Some(quantity) {
                continue;
            }
            let (least, most) = parameter.range();
            let mut other = part.clone();
            let texts: Vec<(f64, String)> = (0..200)
                .map(|step| least + f64::from(step))
                .take_while(|step| *step <= most)
                .map(|step| {
                    other.set_value(own, step);
                    (step, quantity.unit().text(quantity.of(&other, &terms)))
                })
                .collect();
            let moves = texts.iter().any(|(_, text)| *text != texts[0].1);
            for (step, text) in &texts {
                let given = typed(text, parameter, &part, &terms);
                if !moves || ["silent", "∞"].contains(&text.as_str()) {
                    assert_eq!(given, None, "{parameter:?} {quantity:?} {text}");
                    continue;
                }
                let given = given.unwrap_or_else(|| panic!("{parameter:?} {quantity:?} {text}"));
                let same: Vec<f64> = texts
                    .iter()
                    .filter(|(_, other)| other == text)
                    .map(|(step, _)| *step)
                    .collect();
                assert!(
                    same.contains(&given),
                    "{parameter:?} {quantity:?} {step}: {text} is {given}"
                );
                steps += 1;
            }
        }
    }
    assert!(steps > 9_000, "{steps}");
}

#[test]
fn what_a_user_writes_is_what_it_does() {
    let (example, terms) = (example(), terms());
    let level = Parameter::Part(0, named("voice.op3.output_level"));
    let at = |text: &str| typed(text, level, &example, &terms);
    // The mock-ups' ways to the same step: by its number, by the decibels and by the radians.
    for text in ["79", " 79 ", "-15dB", "−15 dB", "2.2rad", "2.22 RAD"] {
        assert_eq!(at(text), Some(79.0), "{text}");
    }
    // Written more closely than a step has it, it is what it says, between two steps and beyond the scale's end.
    for (text, quantity, expected) in [
        ("-15.00 dB", Quantity::Level(2), -15.0),
        ("-18.8 dB", Quantity::Level(2), -18.8),
        ("+3.5 dB", Quantity::Level(2), 3.5),
        ("1.5 rad", Quantity::Index(2), 1.5),
        ("20 rad", Quantity::Index(2), 20.0),
    ] {
        let value = at(text).unwrap();
        let mut other = example.clone();
        other.set_value(named("voice.op3.output_level"), value);
        let number = quantity.of(&other, &terms);
        // -18.81 is what 74 comes to.
        let near = if text == "-18.8 dB" { 0.05 } else { 1e-11 };
        assert!((number - expected).abs() < near, "{text}: {value} is {number}");
    }
    assert_eq!(at("73.25"), Some(73.25));
    // What the value does not do, and what is no number.
    for text in [
        "440 Hz", "3 s", "dB", "-dB", "abc", "1.2.3 dB", "nan dB", "inf dB", "1e3 dB", "--3 dB", "", " ",
    ] {
        assert_eq!(at(text), None, "{text}");
    }
    // The units of the others, each in more than one way.
    let other = |name: &str, text: &str| typed(text, Parameter::Part(0, named(name)), &example, &terms);
    for (name, text, expected) in [
        ("voice.op2.coarse", "x3", 3.0),
        ("voice.op2.coarse", "×0.5", 0.0),
        ("voice.op2.coarse", "880 Hz", 2.0),
        ("voice.op2.coarse", "0.88 kHz", 2.0),
        ("voice.op1.fine", "5%", 5.0),
        ("voice.op1.fine", "+5 %", 5.0),
        ("voice.op1.fine", "×1.05", 5.0),
        ("voice.lfo.speed", "49.25 Hz", 99.0),
        ("voice.lfo.delay", "2.75 s", 99.0),
        ("voice.lfo.delay", "2751 ms", 99.0),
        ("voice.transpose", "-12 st", 12.0),
        ("voice.transpose", "−12 semitones", 12.0),
        ("voice.transpose", "C2", 12.0),
        ("function.pitch_bend_range", "±7 st", 7.0),
        ("voice.pitch_eg.level.1", "-4800 cents", 0.0),
        ("voice.op1.detune", "±0 c", 7.0),
    ] {
        assert_eq!(other(name, text), Some(expected), "{name}: {text}");
    }
    // Nothing but binary64 has an end, however far beyond the scale that is.
    for (name, text, expected) in [
        ("voice.op1.fine", "-99999999.5%", -99_999_999.5),
        ("voice.op1.fine", "1000000000000000000000 %", 1e21),
        ("voice.transpose", "123456789012 st", 123_456_789_036.0),
        ("voice.lfo.delay", "-1 s", f64::NAN),
    ] {
        let value = other(name, text);
        assert_eq!(value.is_none(), expected.is_nan(), "{name}: {text}");
        assert!(
            value.is_none_or(|value| (value / expected - 1.0).abs() < 1e-15),
            "{value:?}"
        );
    }
    // A key by its whole name alone, with the octave that it is in.
    for (text, expected) in [
        ("C3", Some(39.0)),
        (" c#3", Some(40.0)),
        ("Db3", Some(40.0)),
        ("b-1", Some(2.0)),
        ("39", Some(39.0)),
        ("C", None),
        ("C3z", None),
        ("H3", None),
        ("5#3", None),
    ] {
        assert_eq!(other("voice.op1.break_point", text), expected, "{text}");
    }
    // A fixed frequency has every number once within the first steps of its COARSE, which then begin again.
    let fixed = part(&[("voice.op1.mode", 1.0)]);
    let coarse = Parameter::Part(0, named("voice.op1.coarse"));
    let value = typed("50.12 Hz", coarse, &fixed, &terms).unwrap();
    assert!((value - 50.12f64.log10()).abs() < 1e-12, "{value}");
    // Nothing comes to so much where the value moves nothing, or not as far.
    let depth = Parameter::Part(0, named("voice.lfo.pitch_depth"));
    let still = part(&[("voice.pitch_sensitivity", 0.0)]);
    assert_eq!(
        [&example, &still].map(|part| typed("50 c", depth, part, &terms)),
        [Some(32.0), None]
    );
    assert_eq!(other("voice.lfo.speed", "-3 Hz"), None);
    assert_eq!(typed("440 Hz", Parameter::A4, &example, &terms), Some(440.0));
}

#[test]
fn a_number_between_two_steps_has_a_value_of_its_own() {
    let terms = terms();
    let mut draws = 0;
    let mut draw = || {
        draws += 1;
        f64::from(u32::try_from(random::value(0x006d_6561_6e69_6e67, draws) >> 32).unwrap()) / f64::from(u32::MAX)
    };
    let mut checked = 0;
    for _ in 0..60 {
        let mut part = example();
        let every = meant(&part);
        for (parameter, _) in &every {
            let Parameter::Part(_, own) = *parameter else { continue };
            let (least, most) = parameter.range();
            part.set_value(own, draw().mul_add(most - least, least));
        }
        for (parameter, quantity) in meant(&part) {
            let Parameter::Part(_, own) = parameter else { continue };
            let (least, most) = parameter.range();
            let mut other = part.clone();
            let mut at = |value: f64| {
                other.set_value(own, value);
                quantity.of(&other, &terms)
            };
            let wanted = at(draw().mul_add(most - least, least));
            if !wanted.is_finite() {
                continue;
            }
            let written = meaning::Written {
                number: wanted,
                decimals: 12,
                share: 1.0,
            };
            let Some(value) = quantity.value_at(own, &part, &terms, written) else {
                assert_eq!(at(least), at(most), "{parameter:?} {quantity:?} {wanted}");
                continue;
            };
            let found = at(value);
            let near = 1e-9 * (1.0 + wanted.abs());
            assert!(
                (found - wanted).abs() <= near,
                "{parameter:?} {quantity:?}: {wanted}, and at {value} {found}"
            );
            checked += 1;
        }
    }
    assert!(checked > 4_000, "{checked}");
}

#[test]
fn numbers_have_the_figures_that_say_something() {
    for (unit, number, expected) in [
        (Unit::Decibel, 0.0, "0.00 dB"),
        (Unit::Decibel, -0.001, "0.00 dB"),
        (Unit::Decibel, 0.001, "0.00 dB"),
        (Unit::Decibel, 3.0, "+3.00 dB"),
        (Unit::Decibel, -18.814, "−18.81 dB"),
        (Unit::Decibel, f64::NEG_INFINITY, "silent"),
        (Unit::Radian, 12.566_37, "12.566 rad"),
        (Unit::Ratio, 1.0, "×1.00"),
        (Unit::Ratio, 0.505, "×0.505"),
        (Unit::Ratio, 61.69, "×61.69"),
        (Unit::Hertz, 0.0, "0 Hz"),
        (Unit::Hertz, 0.062_52, "0.06252 Hz"),
        (Unit::Hertz, 49.254, "49.25 Hz"),
        (Unit::Hertz, 440.0, "440.0 Hz"),
        (Unit::Hertz, 9_999.96, "10000.0 Hz"),
        (Unit::Hertz, 123_456.0, "123.5 kHz"),
        (Unit::Hertz, 1e-5, "1.000e−5 Hz"),
        (Unit::Second, 0.0, "0 ms"),
        (Unit::Second, 0.005, "5.00 ms"),
        (Unit::Second, 0.012_34, "12.3 ms"),
        (Unit::Second, 0.9994, "999 ms"),
        (Unit::Second, 0.9996, "1.00 s"),
        (Unit::Second, 40.26, "40.3 s"),
        (Unit::Second, 1_234.0, "1234 s"),
        (Unit::Second, f64::INFINITY, "∞"),
        (Unit::Cent, 0.0, "±0 c"),
        (Unit::Cent, -0.04, "±0 c"),
        (Unit::Cent, 4.61, "+4.6 c"),
        (Unit::Cent, -4_800.0, "−4800 c"),
        (Unit::Semitone, 12.0, "+12 st"),
        (Unit::Semitone, -0.25, "−0.25 st"),
        (Unit::Percent, 5.0, "+5%"),
        (Unit::Percent, f64::NAN, "—"),
        (Unit::Cent, 1e12, "+1e12 c"),
        // Four figures of it at the most.
        (Unit::Cent, -1.234_567e12, "−1.235e12 c"),
        (Unit::Radian, 4.966_001_555e70, "4.966e70 rad"),
    ] {
        assert_eq!(unit.text(number), expected, "{unit:?} {number}");
    }
}

#[test]
fn a_change_is_said_by_what_tells_the_most_of_it() {
    for (quantity, before, now, expected) in [
        (Quantity::Level(0), -18.81, -12.79, Some("+6.02 dB")),
        (Quantity::Level(0), f64::NEG_INFINITY, -12.79, None),
        (Quantity::Index(0), 1.0, 2.0, Some("+6.02 dB")),
        (Quantity::Index(0), 0.0, 2.0, None),
        (Quantity::Loop, 0.5, 0.25, Some("\u{2212}6.02 dB")),
        (Quantity::Ratio(0), 1.0, 0.5, Some("\u{2212}12 st")),
        (Quantity::Frequency(0), 440.0, 440.0 * 1.5, Some("+7.02 st")),
        (Quantity::LfoFrequency, 0.0, 1.0, None),
        (Quantity::Detune(0), 0.0, 4.61, Some("+4.6 c")),
        (Quantity::Transposition, 12.0, -12.0, Some("\u{2212}24 st")),
        (Quantity::Fine(0), 20.0, 20.0, Some("\u{b1}0%")),
        (Quantity::Segment(0, 0), 0.25, 1.0, Some("\u{d7}4")),
        (Quantity::Glide, 3.0, 1.0, Some("\u{d7}0.33")),
        (Quantity::Glide, 1.0, f64::INFINITY, None),
        (Quantity::Glide, 1.0, 0.0, None),
    ] {
        assert_eq!(
            quantity.change(before, now).as_deref(),
            expected,
            "{quantity:?} {before} {now}"
        );
    }
}

#[test]
fn a_number_says_when_it_is_so_much() {
    let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let mut part = Part::initial(true);
    let of = |quantity: Quantity, part: &Part| quantity.whole_text(part, &terms, Language::English);
    assert_eq!(of(Quantity::Level(0), &part), "0.00 dB at full envelope");
    assert_eq!(of(Quantity::Index(0), &part), "index 12.566 rad");
    assert_eq!(of(Quantity::Ratio(0), &part), "\u{d7}1.00");
    assert_eq!(of(Quantity::Frequency(0), &part), "440.0 Hz at A4");
    assert_eq!(of(Quantity::Scaling(0, 0), &part), "0.00 dB at A0");
    assert_eq!(of(Quantity::Scaling(0, 1), &part), "0.00 dB at C8");
    assert_eq!(of(Quantity::Loop, &part), "\u{3b2} 0.000");
    part.patch.voice.operators[0].mode = Mode::Fixed;
    assert_eq!(of(Quantity::Frequency(0), &part), "10.00 Hz at every key");
    assert_eq!(of(Quantity::Frequency(1), &part), "440.0 Hz at A4");
}

#[test]
fn a_number_is_shorter_where_there_is_less_room() {
    let every = [
        (
            Unit::Decibel,
            -18.814,
            ["\u{2212}18.81", "\u{2212}18.81", "\u{2212}18.8", "\u{2212}19"],
        ),
        (Unit::Decibel, 0.0, ["0.00", "0", "0", "0"]),
        (Unit::Decibel, f64::NEG_INFINITY, ["silent"; 4]),
        (Unit::Radian, 12.566_37, ["12.566", "12.57", "12.6", "13"]),
        (
            Unit::Ratio,
            17.784,
            ["\u{d7}17.784", "\u{d7}17.78", "\u{d7}17.8", "\u{d7}18"],
        ),
        (Unit::Ratio, 10.0, ["\u{d7}10.00", "\u{d7}10", "\u{d7}10", "\u{d7}10"]),
        (Unit::Hertz, 9_772.44, ["9772.4", "9772.4", "9772.4", "9772"]),
        (Unit::Hertz, 440.0, ["440.0", "440", "440", "440"]),
        (Unit::Hertz, 0.062_52, ["0.06252", "0.06", "0.1", "0"]),
        (
            Unit::Hertz,
            1.234e-5,
            ["1.234e\u{2212}5", "1.23e\u{2212}5", "1.2e\u{2212}5", "1e\u{2212}5"],
        ),
        (
            Unit::Hertz,
            1e-10,
            ["1.000e\u{2212}10", "1.00e\u{2212}10", "1.0e\u{2212}10", "1e\u{2212}10"],
        ),
        // Alone it would say neither of what it is nor how much.
        (
            Unit::Hertz,
            123_456.0,
            ["123.5 kHz", "123.5 kHz", "123.5 kHz", "123 kHz"],
        ),
        (Unit::Second, 0.100_4, ["100 ms", "100 ms", "100 ms", "100 ms"]),
        (Unit::Second, 1.204, ["1.20 s", "1.2 s", "1.2 s", "1 s"]),
        (Unit::Second, f64::INFINITY, ["\u{221e}"; 4]),
        (Unit::Cent, 4.61, ["+4.6", "+4.6", "+4.6", "+5"]),
        (Unit::Cent, 1e12, ["+1e12"; 4]),
        (
            Unit::Semitone,
            -0.25,
            ["\u{2212}0.25", "\u{2212}0.25", "\u{2212}0.2", "\u{b1}0"],
        ),
        (Unit::Percent, f64::NAN, ["\u{2014}"; 4]),
    ];
    for (unit, number, expected) in every {
        assert_eq!(unit.number(number), expected[0]);
        for (decimals, expected) in [2, 1, 0].into_iter().zip(&expected[1..]) {
            assert_eq!(unit.short(number, decimals), *expected, "{number} with {decimals}");
        }
        // As many as it has.
        let all = unit.number(number);
        assert!(all.starts_with(&unit.short(number, 9).split(' ').next().unwrap().to_owned()));
    }
}

#[test]
fn a_value_at_rest_does_nothing() {
    let all = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
    let mut count = 0;
    for parameter in PartParameter::all(6) {
        let Some(value) = rest(parameter) else { continue };
        let (least, most) = Parameter::Part(0, parameter).range();
        assert!(least < value && value < most, "{}", parameter.name());
        let mut part = Part::initial(true);
        assert!(part.set_value(parameter, value));
        let quantities = of(parameter, &part);
        if let Some(quantity) = quantities.first() {
            assert_eq!(quantity.of(&part, &all), 0.0, "{}", parameter.name());
            count += 1;
        }
    }
    // The six detunes, the levels of the pitch's envelope, the transposition and the part's own, and the five lines of the
    // first algorithm.
    assert_eq!(count, 17);
}

#[test]
fn a_full_number_has_fifteen_figures() {
    assert_eq!(meaning::full(0.0), "0.000000000000000");
    assert_eq!(meaning::full(core::f64::consts::FRAC_PI_2), "1.57079632679490");
    assert_eq!(meaning::full(-1234.5), "\u{2212}1234.50000000000");
    assert_eq!(meaning::full(999_999_999_999_999.0), "999999999999999");
    assert_eq!(meaning::full(-1.5e300), "\u{2212}1.50000000000000e300");
    // Which come back to within the last of them, wherever the point stands.
    let mut state = 0.7f64;
    for n in 0..4_000 {
        state = (state * 997.0 + 0.123).fract();
        let number = (state - 0.5) * 10f64.powi(n % 40 - 4);
        let text = meaning::full(number).replace('\u{2212}', "-");
        let figures = text
            .split('e')
            .next()
            .unwrap()
            .chars()
            .filter(char::is_ascii_digit)
            .count();
        let least = if number.abs() < 1.0 { 16 } else { 15 };
        assert_eq!(figures, least, "{number}: {text}");
        let back: f64 = text.parse().unwrap();
        assert!(
            (back - number).abs() <= 5e-15 * number.abs().at_least(0.1),
            "{number}: {text}"
        );
    }
}
