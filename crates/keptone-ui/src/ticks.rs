// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The marks of the two scales beside a value's slider (docs/UI.md §4.1.1): the value's own, and that of what the value
//! does, by round numbers of its unit, each where the value comes to it. So it is seen how far apart the steps of a value
//! lie in what is heard.

use crate::meaning::{self, Terms, Unit, Written};
use keptone_host::parameters::Parameter;
use keptone_math::MinMax;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;

/// A mark: the value at which it lies, and what is written there.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    /// The value.
    pub at: f64,
    /// The words.
    pub words: String,
}

/// How many steps a scale has between its marks at the most.
const MOST: f64 = 11.0;

/// The steps by which marks may lie apart, and those of what is an octave.
const STEPS: [f64; 16] = [
    0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1_000.0,
];
const SEMITONES: [f64; 6] = [1.0, 2.0, 3.0, 6.0, 12.0, 24.0];
const CENTS: [f64; 12] = [
    1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 300.0, 600.0, 1_200.0, 2_400.0,
];

/// The powers of ten that times, frequencies and phases have.
const POWERS: [f64; 13] = [1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 0.1, 1.0, 10.0, 100.0, 1e3, 1e4, 1e5, 1e6];

/// The multiples of a step between two numbers.
fn multiples(step: f64, [low, high]: [f64; 2]) -> Vec<f64> {
    let first = (low / step).ceil();
    let every = (0..64u8).map(|n| (first + f64::from(n)) * step);
    every.take_while(|number| *number <= high).collect()
}

/// The marks of a value's own scale: its ends, and round numbers between them.
#[must_use]
pub fn of_the_value(parameter: Parameter) -> Vec<Tick> {
    let (least, most) = parameter.range();
    // Numbers with a sign and decimals take more room.
    let most_of = |step: f64| if least < 0.0 && step < 1.0 { 0.5 * MOST } else { MOST };
    let step = STEPS.into_iter().find(|step| (most - least) / step <= most_of(*step));
    let step = step.unwrap_or(most - least);
    // None so near to an end that their words would meet.
    let near = 0.6 * step;
    let between = multiples(step, [least + near, most - near]);
    let every = [least].into_iter().chain(between).chain([most]);
    let words = |at| meaning::shown(parameter, at);
    every.map(|at| Tick { at, words: words(at) }).collect()
}

/// Round numbers of a unit between two of them.
fn round_numbers(unit: Unit, ends @ [low, high]: [f64; 2]) -> Vec<f64> {
    /// How many times the least the most is where the powers of ten are the marks.
    const FAR: f64 = 30.0;
    let is_by_powers = matches!(unit, Unit::Radian | Unit::Hertz | Unit::Second) && high / low >= FAR;
    if is_by_powers {
        // Two for each power of ten but where there are many of them, and their words are long.
        let is_long = unit != Unit::Radian && high / low > 1e3;
        let of_each: &[f64] = if is_long { &[1.0] } else { &[1.0, 3.0] };
        let every = POWERS
            .iter()
            .flat_map(|power| of_each.iter().map(move |one| one * power));
        return every.filter(|number| (low..=high).contains(number)).collect();
    }
    let steps: &[f64] = match unit {
        Unit::Semitone => &SEMITONES,
        Unit::Cent => &CENTS,
        _ => &STEPS,
    };
    let step = steps.iter().find(|step| (high - low) / **step <= 8.0);
    step.map_or_else(Vec::new, |step| multiples(*step, ends))
}

/// The marks of what a value does in a part: round numbers of its unit, or every C where the value is a key. None where
/// what it does is the same whatever the value is.
#[must_use]
pub fn of_what_it_does(parameter: PartParameter, part: &Part, terms: Option<&Terms>) -> Vec<Tick> {
    let quantity = meaning::of(parameter, part).into_iter().next();
    let Some((quantity, terms)) = quantity.zip(terms) else {
        return of_keys(parameter);
    };
    let (least, most) = Parameter::Part(0, parameter).range();
    let mut own = part.clone();
    let numbers = (0..=32u8).map(|n| {
        own.set_value(parameter, (f64::from(n) / 32.0).mul_add(most - least, least));
        quantity.of(&own, terms)
    });
    // From the softest that is heard to the longest that ends, and for what goes by powers of ten from above 0, where it
    // does not go to both sides of that.
    let is_by_powers = matches!(quantity.unit(), Unit::Radian | Unit::Hertz | Unit::Second) && least >= 0.0;
    let is_there = |number: &f64| number.is_finite() && (!is_by_powers || *number > 0.0);
    let ends = numbers
        .filter(is_there)
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], number| {
            [low.at_most(number), high.at_least(number)]
        });
    let every = round_numbers(quantity.unit(), ends).into_iter().filter_map(|number| {
        let written = Written {
            number,
            decimals: 9,
            share: 1.0,
        };
        let at = quantity.value_at(parameter, part, terms, written);
        Some(Tick {
            at: at.filter(|at| (least..=most).contains(at))?,
            words: if number == 0.0 {
                "0".to_owned()
            } else {
                quantity.unit().short(number, 6)
            },
        })
    });
    let mut every: Vec<Tick> = every.collect();
    // A time becomes shorter as its rate rises.
    every.sort_by(|one, other| one.at.total_cmp(&other.at));
    every
}

/// Every C of a parameter whose values are keys.
fn of_keys(parameter: PartParameter) -> Vec<Tick> {
    let own = Parameter::Part(0, parameter);
    let (least, most) = own.range();
    let every = (0..=127u8).map(|n| least + f64::from(n)).take_while(|at| *at <= most);
    every
        .filter_map(|at| {
            let words = meaning::named(own, at)?;
            let is_one = words
                .strip_prefix('C')
                .is_some_and(|octave| octave.parse::<i32>().is_ok());
            is_one.then_some(Tick { at, words })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{of_the_value, of_what_it_does};
    use crate::meaning::{self, Terms};
    use keptone_host::parameters::Parameter;
    use keptone_model::id::{Area, Kind, PartParameter};
    use keptone_model::part::Part;
    use keptone_model::settings::Settings;

    fn named(name: &str) -> PartParameter {
        PartParameter::of_name(name).unwrap()
    }

    fn words(of: &[super::Tick]) -> Vec<&str> {
        of.iter().map(|tick| tick.words.as_str()).collect()
    }

    #[test]
    fn a_scale_has_its_ends_and_round_numbers_between_them() {
        for (name, expected) in [
            (
                "voice.op1.output_level",
                &["0", "10", "20", "30", "40", "50", "60", "70", "80", "90", "99"][..],
            ),
            ("voice.op1.detune", &["0", "2", "4", "6", "8", "10", "12", "14"]),
            (
                "voice.transpose",
                &["0", "5", "10", "15", "20", "25", "30", "35", "40", "45", "48"],
            ),
            ("function.pitch_bend_range", &["0", "2", "4", "6", "8", "10", "12"]),
            (
                "part.note_shift",
                &["-24", "-20", "-15", "-10", "-5", "0", "5", "10", "15", "20", "24"],
            ),
            (
                "controller.volume",
                &["0", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1"],
            ),
            // Fewer where their words are longer.
            ("graph.op1.to.op2", &["-1", "-0.5", "0", "0.5", "1"]),
        ] {
            let Some(parameter) = PartParameter::of_name(name) else {
                panic!("{name}");
            };
            let every = of_the_value(Parameter::Part(0, parameter));
            assert_eq!(words(&every), expected, "{name}");
            for tick in &every {
                let number: f64 = tick.words.parse().unwrap();
                assert!((tick.at - number).abs() < 1e-9, "{name}: {tick:?}");
            }
        }
    }

    #[test]
    fn what_a_value_does_has_round_numbers_where_the_value_comes_to_them() {
        let terms = Terms::new(&Settings::default(), 440.0, 0.0).unwrap();
        let mut part = Part::initial(true);
        // OP2's envelope goes from 0 to 99 and back, and the pitch's all of its way.
        for (name, value) in [("voice.pitch_eg.level.4", 0.0), ("voice.pitch_eg.level.1", 99.0)] {
            assert!(part.set_value(named(name), value));
        }
        for (name, expected) in [
            // A carrier's level, and how far a modulator moves a phase.
            (
                "voice.op1.output_level",
                &["\u{2212}80", "\u{2212}60", "\u{2212}40", "\u{2212}20", "0"][..],
            ),
            (
                "voice.op2.output_level",
                &["0.001", "0.003", "0.01", "0.03", "0.1", "0.3", "1", "3", "10"],
            ),
            ("voice.op2.fine", &["0", "+20", "+40", "+60", "+80"]),
            (
                "voice.op2.detune",
                &["\u{2212}6", "\u{2212}4", "\u{2212}2", "0", "+2", "+4", "+6"],
            ),
            ("voice.op1.eg.rate.1", &["10 s", "1 s", "100 ms", "10 ms", "1 ms"]),
            ("voice.lfo.speed", &["0.1", "0.3", "1", "3", "10", "30"]),
            (
                "voice.transpose",
                &[
                    "\u{2212}24",
                    "\u{2212}18",
                    "\u{2212}12",
                    "\u{2212}6",
                    "0",
                    "+6",
                    "+12",
                    "+18",
                    "+24",
                ],
            ),
            (
                "voice.op2.break_point",
                &["C0", "C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8"],
            ),
            (
                "function.pitch_bend_range",
                &["0", "+2", "+4", "+6", "+8", "+10", "+12"],
            ),
        ] {
            let every = of_what_it_does(named(name), &part, Some(&terms));
            assert_eq!(words(&every), expected, "{name}");
        }
        // Each lies where the value does what is written there, one after another within the scale.
        let mut count = 0;
        for parameter in PartParameter::all(6).filter(|own| matches!(own.area(), Area::Voice | Area::Function)) {
            let Some(quantity) = meaning::of(parameter, &part).first().copied() else {
                continue;
            };
            if !matches!(parameter.kind(), Kind::Number(_)) {
                continue;
            }
            let every = of_what_it_does(parameter, &part, Some(&terms));
            let (least, most) = Parameter::Part(0, parameter).range();
            assert!(every.iter().all(|tick| (least..=most).contains(&tick.at)), "{every:?}");
            assert!(
                every.is_sorted_by(|one, next| one.at < next.at),
                "{}: {every:?}",
                parameter.name()
            );
            for tick in &every {
                let mut own = part.clone();
                own.set_value(parameter, tick.at);
                let there = quantity.unit().short(quantity.of(&own, &terms), 6);
                let there = there.trim_start_matches('\u{b1}');
                assert_eq!(there, tick.words, "{} at {}", parameter.name(), tick.at);
            }
            count += every.len();
        }
        assert!(count > 200, "{count}");
        // What says nothing has none.
        assert_eq!(
            of_what_it_does(named("voice.op2.rate_scaling"), &part, Some(&terms)),
            []
        );
        assert_eq!(of_what_it_does(named("voice.op2.output_level"), &part, None), []);
        // What a line takes moves a phase to either side.
        assert!(part.set_value(named("voice.op2.output_level"), 80.0));
        let every = of_what_it_does(named("graph.op2.to.op1"), &part, Some(&terms));
        assert_eq!(words(&every), ["\u{2212}2", "\u{2212}1", "0", "1", "2"]);
    }
}
