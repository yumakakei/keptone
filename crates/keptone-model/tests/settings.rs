// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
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
const COUNTS: [&str; 13] = [
    "graph.operators",
    "feedback.max_iterations",
    "voice.count",
    "part.count",
    "json.max_depth",
    "feedback.max_substeps",
    "osc.max_pieces",
    "feedback.substep_factor",
    "output.discontinuity_reach",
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
            ("1, 2, 4, …", Kind::PowerOfTwo) => {
                assert_eq!(spec.default, Value::Integer(default.parse().expect("a power")));
            }
            (bound @ ("≥ 0" | "≥ 1"), Kind::Count(least)) if COUNTS.contains(&name.as_str()) => {
                assert_eq!(bound.ends_with('1'), least == 1, "{name}");
                assert_eq!(
                    spec.default,
                    Value::Integer(default.parse().expect("a count")),
                    "{name}"
                );
            }
            (bound, Kind::Number(bounds) | Kind::NumberOrAutomatic(bounds)) => {
                let expected = match bound {
                    "any" => Bounds::Finite,
                    "> 0" => Bounds::Positive,
                    "≥ 0" => Bounds::NonNegative,
                    "< 1" => Bounds::BelowOne,
                    "[0, 1)" => Bounds::HalfOpen,
                    "[0, 1]" => Bounds::Closed,
                    other => panic!("{name}: bounds {other}"),
                };
                assert_eq!(bounds, expected, "{name}");
                if default.starts_with("min(") {
                    assert_eq!(
                        (spec.kind, spec.default),
                        (Kind::NumberOrAutomatic(bounds), Value::Automatic)
                    );
                } else {
                    assert_eq!(spec.default, Value::Number(number_of(default)), "{name}");
                }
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
    assert_eq!(settings::number_of("json.max_depth"), Some(44));
    assert_eq!(settings::number_of("tuning.transpose_octave"), Some(45));
    assert_eq!(settings::number_of("scaling.key"), Some(46));
    assert_eq!(settings::number_of("tuning.modulation"), Some(47));
    assert_eq!(settings::number_of("feedback.max_substeps"), Some(48));
    assert_eq!(settings::number_of("feedback.relaxation_onset"), Some(49));
    assert_eq!(settings::number_of("scaling.rate_key"), Some(50));
    assert_eq!(settings::number_of("osc.max_pieces"), Some(51));
    assert_eq!(settings::number_of("feedback.substep_factor"), Some(52));
    assert_eq!(settings::number_of("feedback.series_taper"), Some(53));
    assert_eq!(settings::number_of("feedback.series_blend"), Some(54));
    assert_eq!(settings::number_of("adaa.droop_eq_max_db"), Some(55));
    assert_eq!(settings::number_of("adaa.droop_eq_tolerance_db"), Some(56));
    assert_eq!(settings::number_of("engine.flush_below"), Some(57));
    assert_eq!(settings::number_of("syx.export_out_of_range"), Some(58));
    assert_eq!(settings::number_of("output.discontinuity_reach"), Some(59));
    assert_eq!(settings::number_of("output.discontinuity_band"), Some(60));
    assert_eq!(settings::number_of("control.glide_s"), Some(61));
    assert_eq!(settings::number_of("expression.pressure"), Some(62));
    assert_eq!(settings::number_of("expression.brightness"), Some(63));
    assert_eq!(settings::number_of("expression.vibrato"), Some(64));
    assert_eq!(settings::number_of("expression.expression"), Some(65));
    assert_eq!(settings::number_of("midi.mpe_lower"), Some(66));
    assert_eq!(settings::number_of("midi.mpe_upper"), Some(67));
    assert_eq!(settings::number_of("expression.notes"), Some(68));
    assert_eq!(settings::number_of("syx.report_bytes"), Some(69));
    // A renamed setting keeps its place in the table.
    assert_eq!(settings::number_of("output.passband_hz"), Some(26));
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
        ("tuning.a4_hz", Value::Automatic, false),
        ("tuning.a4_hz", Value::Switch(true), false),
        ("eg.end_db", Value::Number(-1.0), true),
        ("eg.end_db", Value::Number(0.0), true),
        ("eg.end_db", Value::Number(f64::MAX), true),
        ("eg.end_db", Value::Number(f64::INFINITY), false),
        ("am.max_steps", Value::Number(-2048.0), true),
        ("feedback.beta_clamp", Value::Number(0.5), true),
        ("feedback.beta_clamp", Value::Number(1.0), true),
        ("feedback.beta_clamp", Value::Number(0.0), true),
        ("feedback.beta_clamp", Value::Number(1.0 + f64::EPSILON), false),
        ("feedback.beta_clamp", Value::Number(-f64::MIN_POSITIVE), false),
        ("feedback.max_iterations", Value::Integer(0), true),
        ("alias.epsilon", Value::Number(0.0), true),
        ("alias.epsilon", Value::Number(f64::MAX), true),
        ("output.gain", Value::Number(-1.0), true),
        ("feedback.series_beta_max", Value::Number(0.0), true),
        ("feedback.series_beta_max", Value::Number(1.0), false),
        ("output.passband_hz", Value::Number(18000.0), true),
        ("output.passband_hz", Value::Automatic, true),
        ("engine.oversampling", Value::Integer(4), true),
        ("engine.oversampling", Value::Integer(3), false),
        ("engine.oversampling", Value::Integer(0), false),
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
        ("feedback.max_substeps", Value::Integer(0), false),
        ("feedback.max_substeps", Value::Integer(1), true),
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
        ("osc.max_pieces", Value::Integer(0), false),
        ("osc.max_pieces", Value::Integer(1), true),
        ("osc.max_pieces", Value::Number(256.0), false),
        ("feedback.substep_factor", Value::Integer(0), false),
        ("feedback.substep_factor", Value::Integer(1), true),
        ("feedback.substep_factor", Value::Number(2.0), false),
        ("feedback.series_taper", Value::Number(0.0), true),
        ("feedback.series_taper", Value::Number(1.0), true),
        ("feedback.series_taper", Value::Number(f64::MAX), true),
        ("feedback.series_taper", Value::Number(-f64::MIN_POSITIVE), false),
        ("feedback.series_blend", Value::Number(0.999), true),
        ("feedback.series_blend", Value::Number(1.0), true),
        ("feedback.series_blend", Value::Number(-0.5), false),
        ("output.discontinuity_band", Value::Number(0.0), true),
        ("output.discontinuity_band", Value::Number(f64::MAX), true),
        ("output.discontinuity_band", Value::Number(-f64::MIN_POSITIVE), false),
        ("control.glide_s", Value::Number(0.01), true),
        ("control.glide_s", Value::Number(-f64::MIN_POSITIVE), false),
        ("feedback.series_blend", Value::Integer(0), false),
        ("adaa.droop_eq_max_db", Value::Number(12.0), true),
        ("adaa.droop_eq_max_db", Value::Number(0.0), false),
        ("adaa.droop_eq_tolerance_db", Value::Number(1e-6), true),
        ("adaa.droop_eq_tolerance_db", Value::Number(-0.01), false),
        ("engine.flush_below", Value::Number(0.0), true),
        ("engine.flush_below", Value::Number(f64::MAX), true),
        ("engine.flush_below", Value::Number(-f64::MIN_POSITIVE), false),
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
