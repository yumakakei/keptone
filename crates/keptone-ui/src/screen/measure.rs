// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How a number of the settings' is shown and written, and by which steps its buttons go.

use super::sections::Measure;
use crate::meaning::Unit;
use crate::words::Language;
use core::iter::once;
use keptone_host::text::number;
use keptone_model::json::{Number, Value};

/// The steps of the scale and of the frame rate, one after another.
const SCALES: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0];
const RATES: &[f64] = &[24.0, 30.0, 48.0, 60.0, 72.0, 90.0, 120.0, 144.0, 165.0, 240.0];

/// The DX7's steps of a level in an octave of the amplitude, and what one is in decibels.
const OCTAVE: f64 = 256.0;
const STEP: f64 = 20.0 * core::f64::consts::LOG10_2 / OCTAVE;

impl Measure {
    /// The value to which its buttons go from the one that there is, up or down: none beyond the last.
    pub fn next(self, own: &Value, is_up: bool) -> Option<Value> {
        if matches!(self, Self::Count | Self::Whole) {
            let own = own.as_u64()?;
            let next = match (self, is_up) {
                (Self::Whole, true) => own.checked_add(1),
                (Self::Whole, false) => own.checked_sub(1),
                (_, true) => own.checked_add(1)?.checked_next_power_of_two(),
                // Below 1 there is none at all.
                (_, false) => own
                    .checked_sub(1)
                    .map(|own| own.checked_ilog2().map_or(0, |power| 1 << power)),
            };
            return Some(Value::Number(Number::from_u64(next?)));
        }
        // What is no number lies beyond the last step.
        let own = own.as_f64().unwrap_or(f64::INFINITY);
        let next = self.step(own, is_up);
        let beyond = self.beyond().filter(|_| is_up && own < f64::INFINITY);
        next.map_or_else(|| beyond.map(|(name, _)| Value::String(name.to_owned())), written)
    }

    /// What a number may be beside one, by its name in the file and in English: no bound, or a time that is none by itself.
    const fn beyond(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Rate => Some(("unlimited", "Unlimited")),
            Self::Hold => Some(("sustain", "At the third level")),
            _ => None,
        }
    }

    /// The number of its steps that is next to another one.
    fn step(self, own: f64, is_up: bool) -> Option<f64> {
        let side = (own, is_up);
        match self {
            Self::Percent => next_to(side, SCALES.iter().copied()),
            Self::Rate => next_to(side, RATES.iter().copied()),
            Self::Hertz | Self::Many => next_to(side, round(-3, 9)),
            // From none at all to ten seconds.
            Self::Time | Self::Hold => next_to(side, once(0.0).chain(round(-5, 0)).chain([10.0])),
            Self::Plain => next_to(side, once(0.0).chain(round(-3, 6))),
            Self::Key => next_to(side, around(own).into_iter()),
            // By tens, the highest of which is the last below 0.
            Self::Level => {
                let every = around(own / 10.0).map(|step| step * 10.0);
                next_to(side, every.into_iter().filter(|level| *level < 0.0))
            }
            Self::Decibel => next_to(side, around(own / OCTAVE).map(|step| step * OCTAVE).into_iter()),
            Self::Tenths => next_to(side, around(own * 10.0).map(|step| step / 10.0).into_iter()),
            Self::Count | Self::Whole => None,
        }
    }

    /// What its field says.
    pub fn text(self, own: &Value, language: Language) -> String {
        if let (Self::Count | Self::Whole, Some(own)) = (self, own.as_u64()) {
            return own.to_string();
        }
        let Some(own) = own.as_f64() else {
            return self.beyond().map_or("", |(_, name)| language.say(name)).to_owned();
        };
        match self {
            Self::Percent => format!("{} %", number(100.0 * own)),
            Self::Rate | Self::Many => number(own),
            Self::Hertz | Self::Key => format!("{} Hz", number(own)),
            Self::Time | Self::Hold => Unit::Second.short(own, 6),
            Self::Decibel => format!("{} dB", number(own * STEP)),
            Self::Level => format!("\u{2212}{} dB", number(-own)),
            // With all of its figures, as it may be far below 1.
            Self::Plain | Self::Tenths | Self::Count | Self::Whole => own.to_string(),
        }
    }

    /// The number that a user has written in it, or what it may be beside one.
    pub fn typed(self, text: &str, language: Language) -> Option<Value> {
        let text = text.trim().to_lowercase();
        if matches!(self, Self::Count | Self::Whole) {
            let figures: String = text.chars().filter(|sign| !sign.is_whitespace()).collect();
            return figures.parse().ok().map(|own| Value::Number(Number::from_u64(own)));
        }
        if let Some((name, english)) = self.beyond()
            && [name, english, language.say(english)]
                .iter()
                .any(|own| own.to_lowercase() == text)
        {
            return Some(Value::String(name.to_owned()));
        }
        // Each unit with how many of it are one of the setting's own, the first where none is written.
        let units: &[(&str, f64)] = match self {
            Self::Percent => &[("%", 100.0)],
            Self::Hertz | Self::Key => &[("hz", 1.0), ("khz", 0.001)],
            Self::Time | Self::Hold => &[
                ("ms", 1e3),
                ("\u{b5}s", 1e6),
                ("\u{3bc}s", 1e6),
                ("us", 1e6),
                ("s", 1.0),
            ],
            Self::Decibel => &[("db", STEP)],
            Self::Level => &[("db", 1.0)],
            _ => &[],
        };
        let is_written = |unit: &&(&str, f64)| {
            let before = text.strip_suffix(unit.0);
            before.is_some_and(|before| !before.ends_with(char::is_alphabetic))
        };
        let (name, each) = units.iter().find(is_written).map_or_else(
            || ("", units.first().map_or(1.0, |(_, each)| *each)),
            |(name, each)| (*name, *each),
        );
        let figures = text
            .strip_suffix(name)?
            .trim()
            .replace(',', ".")
            .replace('\u{2212}', "-");
        written(figures.parse::<f64>().ok()? / each)
    }
}

/// The one of some numbers, which go one after another, that is next to another number, above it or below.
fn next_to((own, is_up): (f64, bool), mut steps: impl DoubleEndedIterator<Item = f64>) -> Option<f64> {
    if is_up {
        steps.find(|step| *step > own)
    } else {
        steps.rfind(|step| *step < own)
    }
}

/// The whole numbers around a number, among which the next one of either side is.
fn around(own: f64) -> [f64; 4] {
    [-1.0, 0.0, 1.0, 2.0].map(|by| own.floor() + by)
}

/// 1, 2 and 5 times each power of ten from one to another.
fn round(from: i32, to: i32) -> impl DoubleEndedIterator<Item = f64> {
    let of = |power: i32| [1, 2, 5].map(|one| format!("{one}e{power}").parse().unwrap_or(0.0));
    (from..=to).flat_map(of)
}

/// A number as JSON, none where it is not finite.
pub fn written(number: f64) -> Option<Value> {
    Number::from_f64(number).map(Value::Number)
}

#[cfg(test)]
mod tests {
    use super::Measure;
    use crate::words::Language;
    use keptone_model::json::{Value, parse};

    fn value(text: &str) -> Value {
        parse(text.as_bytes(), 1).unwrap()
    }

    #[test]
    fn a_number_goes_by_its_steps() {
        use Measure::{Count, Decibel, Hertz, Hold, Key, Level, Many, Percent, Plain, Rate, Tenths, Time, Whole};
        for (measure, every) in [
            (Percent, &["0.5", "0.75", "1"][..]),
            (Percent, &["3.5", "4"]),
            (Rate, &["144", "165", "240", "\"unlimited\""]),
            (Hertz, &["20000", "50000", "100000"]),
            (Key, &["439", "440", "441", "442"]),
            (Time, &["0", "0.00001", "0.00002", "0.00005", "0.0001"]),
            (Time, &["0.002", "0.005", "0.01", "0.02"]),
            (Time, &["1", "2", "5", "10"]),
            (Hold, &["0", "0.00001"]),
            (Hold, &["2", "5", "10", "\"sustain\""]),
            (Level, &["-120", "-110", "-100", "-90"]),
            (Level, &["-20", "-10"]),
            (Many, &["0.5", "1", "2", "5", "10"]),
            (Decibel, &["1792", "2048", "2304"]),
            (Plain, &["0", "0.001", "0.002"]),
            (Plain, &["0.2", "0.5", "1", "2", "5"]),
            (
                Tenths,
                &[
                    "-0.1", "0", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1",
                ],
            ),
            (Count, &["0", "1", "2", "4", "8"]),
            (Count, &["1048576", "2097152"]),
            (Whole, &["0", "1", "2", "3"]),
        ] {
            for two in every.windows(2) {
                let [below, above] = [two[0], two[1]].map(value);
                assert_eq!(
                    measure.next(&below, true).as_ref(),
                    Some(&above),
                    "{measure:?} from {}",
                    two[0]
                );
                assert_eq!(
                    measure.next(&above, false).as_ref(),
                    Some(&below),
                    "{measure:?} from {}",
                    two[1]
                );
            }
        }
        // From between two of them to the next one of either side.
        for (measure, own, [down, up]) in [
            (Percent, "1.1", ["1", "1.25"]),
            (Rate, "59.94", ["48", "60"]),
            (Hertz, "49096", ["20000", "50000"]),
            (Key, "440.5", ["440", "441"]),
            (Time, "0.0000305", ["0.00002", "0.00005"]),
            (Decibel, "2000", ["1792", "2048"]),
            (Plain, "0.7", ["0.5", "1"]),
            (Tenths, "0.95", ["0.9", "1"]),
            (Tenths, "-3.25", ["-3.3", "-3.2"]),
            (Count, "100", ["64", "128"]),
        ] {
            let own = value(own);
            assert_eq!(
                [false, true].map(|is_up| measure.next(&own, is_up)),
                [down, up].map(|own| Some(value(own)))
            );
        }
        for (measure, own, is_up) in [
            (Percent, "0.5", false),
            (Percent, "7", true),
            (Rate, "24", false),
            (Rate, "\"unlimited\"", true),
            (Time, "0", false),
            (Time, "10", true),
            (Hold, "\"sustain\"", true),
            (Level, "-10", true),
            (Level, "-3", true),
            (Many, "0.001", false),
            (Plain, "0", false),
            (Count, "0", false),
            (Count, "18446744073709551615", true),
            (Whole, "0", false),
            (Whole, "18446744073709551615", true),
        ] {
            assert_eq!(measure.next(&value(own), is_up), None, "{measure:?} from {own}");
        }
    }

    #[test]
    fn a_number_is_shown_and_written_by_its_unit() {
        use Measure::{Count, Decibel, Hertz, Hold, Key, Level, Many, Percent, Plain, Rate, Tenths, Time, Whole};
        let [english, japanese] = Language::ALL;
        for (measure, own, text) in [
            (Percent, "1.1", "110 %"),
            (Percent, "1.375", "137.5 %"),
            (Rate, "59.94", "59.94"),
            (Rate, "\"unlimited\"", "Unlimited"),
            (Hertz, "49096", "49096 Hz"),
            (Key, "440", "440 Hz"),
            (Time, "0.002", "2 ms"),
            (Time, "0.0000305", "0.0305 ms"),
            (Time, "0", "0 ms"),
            (Time, "2.5", "2.5 s"),
            (Hold, "1", "1 s"),
            (Hold, "\"sustain\"", "At the third level"),
            (Level, "-100", "\u{2212}100 dB"),
            (Level, "-62.5", "\u{2212}62.5 dB"),
            (Many, "2.5", "2.5"),
            (Decibel, "2048", "48.165 dB"),
            (Plain, "0.5", "0.5"),
            (Plain, "0.0001", "0.0001"),
            (Tenths, "0.9", "0.9"),
            (Count, "1048576", "1048576"),
            (Whole, "18446744073709551615", "18446744073709551615"),
        ] {
            assert_eq!(measure.text(&value(own), english), text);
        }
        assert_eq!(Rate.text(&value("\"unlimited\""), japanese), "無制限");
        for (measure, text, own) in [
            (Percent, "110", Some("1.1")),
            (Percent, " 137,5 % ", Some("1.375")),
            (Percent, "unlimited", None),
            (Rate, "59.94", Some("59.94")),
            (Rate, "Unlimited", Some("\"unlimited\"")),
            (Rate, "無制限", None),
            (Hertz, "44.1 kHz", Some("44100")),
            (Hertz, "49096 Hz", Some("49096")),
            (Key, "442", Some("442")),
            (Time, "5", Some("0.005")),
            (Time, "5 ms", Some("0.005")),
            (Time, "0,25 s", Some("0.25")),
            (Time, "30 \u{b5}s", Some("0.00003")),
            (Time, "30us", Some("0.00003")),
            (Time, "5 minutes", None),
            (Time, "sustain", None),
            (Hold, "250", Some("0.25")),
            (Hold, "at the third level", Some("\"sustain\"")),
            (Hold, "Sustain", Some("\"sustain\"")),
            (Level, "-120", Some("-120")),
            (Level, "\u{2212}62,5 dB", Some("-62.5")),
            (Many, "3", Some("3")),
            (Plain, "\u{2212}1", Some("-1")),
            (Plain, "infinity", None),
            (Plain, "nan", None),
            (Tenths, "0.95", Some("0.95")),
            (Count, "1 048 576", Some("1048576")),
            (Count, "1.5", None),
            (Count, "-1", None),
            (Whole, "18446744073709551616", None),
            (Whole, "", None),
        ] {
            assert_eq!(measure.typed(text, english), own.map(value), "{measure:?}: {text}");
        }
        assert_eq!(Rate.typed("無制限", japanese), Some(value("\"unlimited\"")));
        assert_eq!(Rate.typed("unlimited", japanese), Some(value("\"unlimited\"")));
        assert_eq!(Hold.typed("レベル 3 で", japanese), Some(value("\"sustain\"")));
        let own = Decibel
            .typed("48.165 dB", english)
            .and_then(|own| own.as_f64())
            .unwrap();
        assert!((own - 2_048.0).abs() < 0.03, "{own}");
    }
}
