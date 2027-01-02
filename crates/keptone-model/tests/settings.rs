// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The settings against MATH §17, docs/math/17-settings.md, whose table this
//! file reads: every row a setting, in its order, its name, its values and its
//! default as the table gives them; and each setting takes what its values
//! are, and nothing else.

use keptone_model::id::{Area, ParameterId};
use keptone_model::json;
use keptone_model::settings::{self, Bounds, Kind, SPECS, Settings, Value};

/// The rows of MATH §17's table: each setting's name, default and values, as
/// the table writes them.
fn table() -> Vec<(String, String, String)> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/math/17-settings.md");
    let math = std::fs::read_to_string(path).expect("docs/math/17-settings.md");
    let start = math.find("## 17. Settings index").expect("MATH §17");
    math[start..]
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.split(" | ").collect();
            let name = cells[0].trim_start_matches("| `").trim_end_matches('`');
            (name.to_owned(), cells[1].to_owned(), cells[2].to_owned())
        })
        .collect()
}

/// The settings that are counts, which the table writes as "≥ 1" or "≥ 0"
/// as it writes a number.
const COUNTS: [&str; 9] = [
    "graph.operators",
    "voice.count",
    "part.count",
    "json.max_depth",
    "voice.max_panels",
    "midi.mpe_lower",
    "midi.mpe_upper",
    "expression.notes",
    "syx.report_bytes",
];

/// A number as the table writes a default: with a minus sign, a power of two,
/// a quotient, and a note after it.
fn number_of(text: &str) -> f64 {
    let text = text
        .trim_end_matches(" (provisional)")
        .trim_end_matches(" dB")
        .replace('−', "-");
    match text.as_str() {
        "2⁻⁵³" => 2.0_f64.powi(-53),
        "2⁻¹⁰" => 2.0_f64.powi(-10),
        "2⁻⁵⁰⁰" => 2.0_f64.powi(-500),
        _ => match text.split_once('/') {
            Some((numerator, denominator)) => {
                numerator.parse::<f64>().expect("a numerator") / denominator.parse::<f64>().expect("a denominator")
            }
            None => text.parse().expect("a number"),
        },
    }
}

#[test]
fn the_settings_that_a_host_sees_have_their_numbers() {
    assert_eq!(settings::number_of("tuning.a4_hz"), Some(settings::A4_HZ));
    assert_eq!(settings::number_of("output.gain"), Some(settings::OUTPUT_GAIN));
    assert_eq!(settings::number_of("part.count"), Some(settings::PART_COUNT));
    assert_eq!(settings::number_of("graph.operators"), Some(settings::OPERATORS));
}

#[test]
fn every_setting_of_math_17() {
    let table = table();
    assert_eq!(table.len(), SPECS.len());
    for ((name, default, values), spec) in table.iter().zip(SPECS) {
        assert_eq!(name, spec.name);
        match (values.as_str(), spec.kind) {
            ("bool", Kind::Switch) => assert_eq!(spec.default, Value::Switch(default == "true"), "{name}"),
            ("u64", Kind::Seed) => assert_eq!(spec.default, Value::Integer(default.parse().expect("a seed"))),
            (bound @ ("≥ 0" | "≥ 1"), Kind::Count(least)) if COUNTS.contains(&name.as_str()) => {
                assert_eq!(bound.ends_with('1'), least == 1, "{name}");
                assert_eq!(
                    spec.default,
                    Value::Integer(default.parse().expect("a count")),
                    "{name}"
                );
            }
            (bound, Kind::Number(bounds)) => {
                let expected = match bound {
                    "any" => Bounds::Finite,
                    "> 0" => Bounds::Positive,
                    "≥ 0" => Bounds::NonNegative,
                    "< 1" => Bounds::BelowOne,
                    other => panic!("{name}: bounds {other}"),
                };
                assert_eq!(bounds, expected, "{name}");
                assert_eq!(spec.default, Value::Number(number_of(default)), "{name}");
            }
            (choices, Kind::Choice(names)) => {
                let listed: Vec<&str> = choices.split(" / ").collect();
                assert_eq!(listed, names, "{name}");
                let default = default.trim_end_matches(" (provisional)");
                let place = names.iter().position(|&choice| choice == default).expect("the default");
                assert_eq!(
                    spec.default,
                    Value::Choice(u8::try_from(place).expect("a few")),
                    "{name}"
                );
            }
            (values, kind) => panic!("{name}: {values} against {kind:?}"),
        }
        assert!(spec.takes(spec.default), "{name}");
    }
}

#[test]
fn numbers_names_and_ids() {
    for (number, spec) in (0..).zip(SPECS) {
        assert_eq!(settings::number_of(spec.name), Some(number));
        let number = u32::from(number);
        let id = ParameterId::new(Area::Setting, 0, number).expect("an ID");
        assert_eq!((id.area(), id.part(), id.number()), (Area::Setting, 0, number));
    }
    assert_eq!(settings::number_of("voice.name"), None);
    let settings = Settings::default();
    for (number, spec) in (0..).zip(SPECS) {
        assert_eq!(settings.get(number), Some(spec.default));
    }
    assert_eq!(settings.get(beyond()), None);
    // A setting added later takes the next number, whatever its section.
    assert_eq!(settings::number_of("json.max_depth"), Some(27));
    assert_eq!(settings::number_of("tuning.transpose_octave"), Some(28));
    assert_eq!(settings::number_of("scaling.key"), Some(29));
    assert_eq!(settings::number_of("tuning.modulation"), Some(30));
    assert_eq!(settings::number_of("feedback.relaxation_onset"), Some(31));
    assert_eq!(settings::number_of("scaling.rate_key"), Some(32));
    assert_eq!(settings::number_of("syx.export_out_of_range"), Some(33));
    assert_eq!(settings::number_of("control.glide_s"), Some(34));
    assert_eq!(settings::number_of("expression.pressure"), Some(35));
    assert_eq!(settings::number_of("expression.brightness"), Some(36));
    assert_eq!(settings::number_of("expression.vibrato"), Some(37));
    assert_eq!(settings::number_of("expression.expression"), Some(38));
    assert_eq!(settings::number_of("midi.mpe_lower"), Some(39));
    assert_eq!(settings::number_of("midi.mpe_upper"), Some(40));
    assert_eq!(settings::number_of("expression.notes"), Some(41));
    assert_eq!(settings::number_of("syx.report_bytes"), Some(42));
}

/// The number after the last setting's.
fn beyond() -> u16 {
    u16::try_from(settings::COUNT).expect("a few settings")
}

/// The number of a setting of a name.
fn number(name: &str) -> u16 {
    settings::number_of(name).expect("a setting")
}

#[test]
fn each_expression_takes_a_controller_or_none() {
    for (name, default) in [
        ("expression.pressure", 4),
        ("expression.brightness", 2),
        ("expression.vibrato", 1),
        ("expression.expression", 3),
    ] {
        let mut settings = Settings::new();
        assert_eq!(settings.get(number(name)), Some(Value::Choice(default)), "{name}");
        for controller in 0..5 {
            assert!(settings.set(number(name), Value::Choice(controller)), "{name}");
        }
        assert!(!settings.set(number(name), Value::Choice(5)), "{name}");
    }
}

#[test]
fn each_setting_takes_its_values() {
    let mut settings = Settings::new();
    let cases = [
        ("tuning.a4_hz", Value::Number(432.0), true),
        ("tuning.a4_hz", Value::Number(0.0), false),
        ("tuning.a4_hz", Value::Number(f64::NAN), false),
        ("tuning.a4_hz", Value::Number(f64::INFINITY), false),
        ("tuning.a4_hz", Value::Switch(true), false),
        ("output.kernel_s", Value::Number(1e-3), true),
        ("output.kernel_s", Value::Number(0.0), false),
        ("voice.max_panels", Value::Integer(0), false),
        ("voice.max_panels", Value::Integer(1), true),
        ("voice.max_panels", Value::Number(4096.0), false),
        ("am.max_steps", Value::Number(-2048.0), true),
        ("output.gain", Value::Number(-1.0), true),
        ("voice.count", Value::Integer(0), false),
        ("voice.count", Value::Integer(1), true),
        ("json.max_depth", Value::Integer(0), true),
        ("lfo.seed", Value::Integer(u64::MAX), true),
        ("voice.steal", Value::Choice(3), true),
        ("voice.steal", Value::Choice(4), false),
        ("eg.attack_jump", Value::Switch(false), true),
        ("eg.attack_jump", Value::Choice(1), false),
        ("scaling.key", Value::Choice(2), true),
        ("scaling.key", Value::Choice(3), false),
        ("scaling.key", Value::Switch(true), false),
        ("tuning.transpose_octave", Value::Choice(1), true),
        ("tuning.transpose_octave", Value::Choice(2), false),
        ("tuning.modulation", Value::Choice(1), true),
        ("tuning.modulation", Value::Choice(2), false),
        ("feedback.relaxation_onset", Value::Number(0.0), true),
        ("feedback.relaxation_onset", Value::Number(1.0), false),
        (
            "feedback.relaxation_onset",
            Value::Number(1.0 - f64::EPSILON / 2.0),
            true,
        ),
        ("feedback.relaxation_onset", Value::Number(f64::MIN), true),
        ("scaling.rate_key", Value::Choice(1), true),
        ("scaling.rate_key", Value::Choice(2), false),
        ("scaling.rate_key", Value::Number(0.0), false),
        ("control.glide_s", Value::Number(0.01), true),
        ("control.glide_s", Value::Number(-f64::MIN_POSITIVE), false),
    ];
    for (name, value, takes) in cases {
        let before = settings.clone();
        assert_eq!(settings.set(number(name), value), takes, "{name} = {value:?}");
        if takes {
            assert_eq!(settings.get(number(name)), Some(value));
        } else {
            assert_eq!(settings, before, "{name} = {value:?}");
        }
    }
    assert!(!settings.set(beyond(), Value::Switch(true)));
    // −0 is taken as +0.
    assert!(settings.set(number("output.gain"), Value::Number(-0.0)));
    let Some(Value::Number(gain)) = settings.get(number("output.gain")) else {
        panic!("a number");
    };
    assert!(gain.is_sign_positive());
}

#[test]
fn a_setting_is_read_as_it_is_written_and_nothing_else_is() {
    let read = |spec: &settings::Spec, text: &str| spec.read(&json::parse(text.as_bytes(), 8).expect("a value"));
    for spec in &SPECS {
        let (every, others): (Vec<Value>, &[&str]) = match spec.kind {
            Kind::Switch => (vec![Value::Switch(false), Value::Switch(true)], &["0", "1", "\"on\""]),
            Kind::Choice(names) => {
                let few = 0..u8::try_from(names.len()).expect("a few names");
                // No other name, and no number of one.
                let others: &[&str] = &["\"none of them\"", "\"\"", "0", "true"];
                (few.map(Value::Choice).collect(), others)
            }
            Kind::Number(_) => ([0.1, -2.5e-300, 3.0].map(Value::Number).to_vec(), &["\"3\"", "false"]),
            Kind::Count(_) | Kind::Seed => (
                [0, 1, u64::MAX].map(Value::Integer).to_vec(),
                &["-1", "0.5", "\"1\"", "true"],
            ),
        };
        for value in every {
            assert_eq!(spec.read(&spec.written(value)), Some(value), "{}", spec.name);
        }
        for other in others.iter().chain(&["null", "[]", "{}"]) {
            assert_eq!(read(spec, other), None, "{} = {other}", spec.name);
        }
    }
}
